-- MySQL client script with routines between DELIMITER lines.
CREATE TABLE orders (
  id INT UNSIGNED NOT NULL AUTO_INCREMENT,
  customer VARCHAR(80) NOT NULL COMMENT 'Buyer name',
  total DECIMAL(10, 2) NOT NULL DEFAULT 0,
  PRIMARY KEY (id),
  KEY ix_customer (customer)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE orders_archive LIKE orders;

CREATE USER 'reporter'@'localhost' IDENTIFIED BY 'change-me';
GRANT SELECT ON shop.* TO 'reporter'@'localhost';

DELIMITER //

CREATE PROCEDURE archive_orders(IN minimum DECIMAL(10, 2))
BEGIN
  INSERT INTO orders_archive (id, customer, total)
  SELECT o.id, o.customer, o.total
  FROM orders AS o
  WHERE o.total < minimum XOR o.customer = 'internal';

  DELETE FROM orders WHERE total < minimum;
END//

CREATE TRIGGER orders_audit AFTER INSERT ON orders
FOR EACH ROW
INSERT INTO order_log (order_id) VALUES (NEW.id)//

DELIMITER ;

LOAD DATA LOCAL INFILE 'orders.csv' INTO TABLE orders
FIELDS TERMINATED BY ','
(customer, @amount)
SET total = @amount;

SET @running := 0;
SELECT customer, @running := @running + total
FROM orders
WHERE MATCH (customer) AGAINST ('smith' IN BOOLEAN MODE);

SELECT customer, SUM(total) AS revenue
FROM orders
GROUP BY customer WITH ROLLUP;

# Runs each night. It's safe to run twice.
DELIMITER $$
CREATE EVENT purge_orders ON SCHEDULE EVERY 1 DAY STARTS '2026-01-01 02:00:00' DO
BEGIN
  #Removes test rows first.
  DECLARE v_removed INT;
  DELETE LOW_PRIORITY FROM orders WHERE customer = 'test';
  SELECT COUNT(*) FROM orders_archive INTO v_removed;
  IF v_removed > 1000 THEN
    CALL archive_orders(10);
  END IF;
END$$
DELIMITER ;

CREATE TABLE order_totals (
  day DATE NOT NULL,
  changed DATETIME(3) DEFAULT CURRENT_TIMESTAMP(3) ON UPDATE CURRENT_TIMESTAMP(3),
  KEY date (day) COMMENT 'by day'
) SELECT DATE(placed_at) AS day FROM orders;

ALTER TABLE orders CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
UPDATE IGNORE orders SET total = total * 2;
